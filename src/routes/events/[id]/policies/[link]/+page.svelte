<script lang="ts">
  import { page } from "$app/state";
  import Empty from "$lib/app/Empty.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { events } from "$lib/events/api";
  import PolicyForm from "$lib/events/PolicyForm.svelte";
  const event = new Loaded(() => events.get(page.params.id!));
</script>

<Section from={event}>
  {#snippet children(e)}
    {@const link = e.policies.find((p) => p.id === page.params.link)}
    {#if link}<PolicyForm event={e} {link} />
    {:else}<section class="card"><Empty mood="worry" heading="h1" title="This policy is not linked" detail="The link may have been removed."><Button href="/events/{e.record.id}?tab=policies">Back to event</Button></Empty></section>{/if}
  {/snippet}
</Section>
