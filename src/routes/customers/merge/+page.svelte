<script lang="ts">
  import { page } from "$app/state";
  import MergePage from "$lib/customers/MergePage.svelte";
  const keep = $derived(page.url.searchParams.get("keep") ?? "");
  const other = $derived(page.url.searchParams.get("other") ?? "");
</script>

{#key `${keep} ${other}`}<MergePage {keep} {other} />{/key}
