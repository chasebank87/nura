<script lang="ts">
  import { Button } from "$lib/components/ui/button";
  import * as Dialog from "$lib/components/ui/dialog";
  import type { Form } from "./form.svelte";
  import { shown } from "./rebase";
  // Put this once in every form page. It shows problems, restored drafts and the unsaved-changes question.
  let { form }: { form: Form } = $props();
</script>

{#if form.restored}<p class="note" role="status">Your unsaved draft is back.</p>{/if}
{#if form.problem}<p class="note bad" role="alert">{form.problem}</p>{/if}
{#if form.clashes.length}
  <ul class="note grid gap-3" aria-label="Values that changed in two places">
    {#each form.clashes as c (c.field)}
      {@const about = form.labels[c.field]}
      <li class="grid gap-2">
        <p><b>{about?.label ?? c.field.replaceAll("_", " ")}</b> was changed somewhere else too.</p>
        <div class="flex flex-wrap gap-2">
          <Button size="sm" variant="secondary" onclick={() => form.settle(c.field, "mine")}>{about ? `Keep yours: ${shown(c.mine, about.options)}` : "Keep yours"}</Button>
          <Button size="sm" variant="secondary" onclick={() => form.settle(c.field, "theirs")}>{about ? `Use the saved one: ${shown(c.theirs, about.options)}` : "Use the saved one"}</Button>
        </div>
      </li>
    {/each}
  </ul>
{/if}

<Dialog.Root open={form.leaving !== null} onOpenChange={(open) => !open && form.stay()}>
  <Dialog.Content>
    <Dialog.Header>
      <Dialog.Title>Keep your changes?</Dialog.Title>
      <Dialog.Description>This form has changes that aren't saved.</Dialog.Description>
    </Dialog.Header>
    <Dialog.Footer>
      <Button variant="ghost" onclick={form.discard}>Discard</Button>
      <Button variant="secondary" onclick={form.keepDraft}>Keep draft</Button>
      <Button onclick={form.stay}>Keep editing</Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
