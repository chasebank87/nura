<script lang="ts">
  import { Mail, MapPin, Phone } from "@lucide/svelte";
  import { toast } from "svelte-sonner";
  import Ask from "$lib/app/Ask.svelte";
  import { asError, explain } from "$lib/app/call";
  import { Button } from "$lib/components/ui/button";
  import * as Dialog from "$lib/components/ui/dialog";
  import Nura from "$lib/nura/Nura.svelte";
  import { prefs } from "$lib/settings/prefs.svelte";
  import { contact, type Record_ } from "./api";

  let { customer }: { customer: Record_ } = $props();
  type Kind = "call" | "email" | "map";
  const app: Record<Kind, string> = { call: "phone app", email: "email app", map: "Maps app" };
  const asks: Record<string, string> = {
    unknown: "Permission is unknown. Go ahead only if you know they are fine with it.",
    unverified: "This permission was never checked. Go ahead only if you know they are fine with it.",
  };
  const rules: Record<string, string> = {
    do_not_contact: "is marked Do Not Contact, which overrides every permission.",
    denied: "denied permission.",
    refusal_unverified: "has a refusal that you haven't reviewed.",
    channel_not_allowed: "gave permission for other channels only.",
  };
  let kind = $state<Kind>("call");
  let warning = $state(false);
  let blocked = $state(false);
  let why = $state("");

  const address = $derived([customer.address, customer.zip].filter(Boolean).join(" "));
  const detail = $derived(kind === "map" ? "Maps gets this address and can use the network to look it up." : (asks[why] ?? ""));

  async function open(which: Kind, confirmed = false) {
    kind = which;
    try {
      const result = await contact.open(customer.id, which, confirmed);
      why = result.why;
      if (result.verdict === "blocked") { warning = false; blocked = true; }
      else if (!result.opened) warning = true;
    } catch (raw) {
      const error = asError(raw);
      toast.error(error.code === "invalid" ? "The saved value can't be opened. Edit it and try again." : error.code === "storage" ? `The ${app[which]} didn't open.` : explain(error));
    }
  }
</script>

{#if customer.phone}<Button variant="secondary" onclick={() => open("call")}><Phone aria-hidden="true" />Call</Button>{/if}
{#if customer.email}<Button variant="secondary" onclick={() => open("email")}><Mail aria-hidden="true" />Email</Button>{/if}
{#if customer.address}<Button variant="secondary" onclick={() => open("map")}><MapPin aria-hidden="true" />Map</Button>{/if}

<Ask bind:open={warning} title={kind === "map" ? "Open this address in Maps?" : `Contact ${customer.name}?`} {detail} action={kind === "map" ? "Open in Maps" : `Open ${app[kind]}`} onconfirm={() => open(kind, true)}>
  {#if kind === "map"}<p class="note break-words select-text">{address}</p>{/if}
</Ask>
<Dialog.Root bind:open={blocked}>
  <Dialog.Content>
    {#if prefs.show_nura}<div class="grid justify-items-center"><Nura mood="worry" size={110} /></div>{/if}
    <Dialog.Header>
      <Dialog.Title>Let's leave {customer.name} be</Dialog.Title>
      <Dialog.Description>{customer.name} {rules[why] ?? "can't be contacted this way."} The {app[kind]} was not opened.</Dialog.Description>
    </Dialog.Header>
    <Dialog.Footer>
      <Button variant="secondary" href="/customers/{customer.id}/consent">Review permission</Button>
      <Button onclick={() => (blocked = false)}>Got it</Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
