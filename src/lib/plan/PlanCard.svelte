<script lang="ts">
  // "Nura's plan for this week" on Today (spec §10.3). The number is counted on this device. The card hides once the
  // week is applied or dismissed, on every device. A "Review N tasks" button from the chat opens the same sheet here,
  // with the focus, horizon and cap the model passed.
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { asError, changed, explain } from "$lib/app/call";
  import { toast } from "svelte-sonner";
  import { Loaded } from "$lib/app/load.svelte";
  import { Button } from "$lib/components/ui/button";
  import { plan, type Spec } from "./api";
  import PlanSheet from "./PlanSheet.svelte";
  import { DEFAULT_SPEC, TITLE, cardLine, specFromQuery } from "./sheet";

  const card = new Loaded(plan.card);
  let opened = $state.raw<Spec | null>(null);
  const asked = $derived(specFromQuery(page.url.searchParams));
  const spec = $derived(opened ?? asked);

  function close() {
    opened = null;
    if (asked) void goto("/", { replaceState: true, noScroll: true });
    void card.reload();
  }

  async function dismiss() {
    try {
      await plan.dismiss();
      changed.dispatchEvent(new Event("change"));
      toast.success("Dismissed this week's plan");
    } catch (error) {
      toast.error(explain(asError(error)));
    }
  }
</script>

{#if card.data?.show}
  <section class="card" aria-labelledby="nura-plan">
    <h2 id="nura-plan" class="mb-1">{TITLE}</h2>
    <p class="text-muted-foreground">{cardLine(card.data.count)}</p>
    <div class="mt-3 flex flex-wrap gap-2">
      <Button size="sm" onclick={() => (opened = DEFAULT_SPEC)}>Review</Button>
      <Button size="sm" variant="secondary" onclick={dismiss}>Dismiss</Button>
    </div>
  </section>
{/if}
{#if spec}<PlanSheet {spec} onclose={close} />{/if}
