<script lang="ts">
  import { page } from "$app/state";
  import Empty from "$lib/app/Empty.svelte";
  import { Button } from "$lib/components/ui/button";
</script>

<section class="card">
  <Empty mood="worry" heading="h1" title={page.status === 404 ? "There is no such page" : "This page didn't open"} detail="Nothing was changed. Your records are still here.">
    <Button href="/">Back to Today</Button>
  </Empty>
</section>
