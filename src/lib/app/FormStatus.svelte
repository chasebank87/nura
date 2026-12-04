<script lang="ts">
  import { Button } from "$lib/components/ui/button";
  import * as Dialog from "$lib/components/ui/dialog";
  import type { Form } from "./form.svelte";
  // Put this once in every form page. It shows problems, restored drafts and the unsaved-changes question.
  let { form }: { form: Form } = $props();
</script>

{#if form.restored}<p class="note" role="status">Your unsaved draft is back.</p>{/if}
{#if form.problem}<p class="note bad" role="alert">{form.problem}</p>{/if}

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
