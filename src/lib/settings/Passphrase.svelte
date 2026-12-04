<script lang="ts">
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  let { value = $bindable(), label = "Passphrase", problem = "" }: { value: string; label?: string; problem?: string } = $props();
  const uid = $props.id();
</script>

<div class="grid gap-1.5">
  <Label for={uid}>{label}</Label>
  <Input id={uid} type="password" autocomplete="current-password" bind:value aria-invalid={!!problem} aria-describedby={problem ? `${uid}-note` : undefined} required />
  {#if problem}<p id="{uid}-note" class="text-destructive text-sm" role="alert">{problem}</p>{/if}
</div>
