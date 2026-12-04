<script lang="ts">
  import Ask from "$lib/app/Ask.svelte";
  import { act } from "$lib/app/call";
  import { parseMoney, todayText } from "$lib/app/format";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { policies } from "./api";

  let { policy, open = $bindable() }: { policy: string; open: boolean } = $props();
  const uid = $props.id();
  let month = $state(todayText().slice(0, 7));
  let amount = $state("");
  const cents = $derived(parseMoney(amount));
  const bad = $derived(cents !== null && Number.isNaN(cents));
  const badMonth = $derived(!/^\d{4}-(0[1-9]|1[0-2])$/.test(month));
  const save = async () => (await act(() => policies.residual(policy, month, cents), "Monthly residual changed")) !== null;
  $effect(() => {
    if (open) amount = "";
  });
</script>

<Ask bind:open title="Change monthly residual" detail="Earlier months keep their amount." action="Save change" disabled={bad || badMonth} onconfirm={save}>
  <div class="grid gap-1.5"><Label for="{uid}-month">From month</Label><Input id="{uid}-month" type="month" placeholder="2027-01" bind:value={month} aria-invalid={badMonth} />{#if badMonth}<p class="text-destructive text-sm">Use a year and month, like 2027-01.</p>{/if}</div>
  <div class="grid gap-1.5"><Label for="{uid}-amount">Monthly amount</Label><Input id="{uid}-amount" bind:value={amount} aria-invalid={bad} autocomplete="off" />
    <p class="text-sm {bad ? 'text-destructive' : 'text-muted-foreground'}">{bad ? "Enter an amount of zero or more, like 12.00." : "Leave it empty if the new amount is unknown."}</p></div>
</Ask>
