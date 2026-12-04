<script lang="ts">
  import Ask from "$lib/app/Ask.svelte";
  import { act } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import { plural } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { planTypes, type PlanType } from "$lib/plans/api";
  import SettingsNav from "$lib/settings/SettingsNav.svelte";

  const types = new Loaded(planTypes.list);
  const uid = $props.id();
  let editing = $state(false);
  let deleting = $state(false);
  let target = $state.raw<PlanType>();
  let name = $state("");
  let description = $state("");

  function edit(type?: PlanType) {
    target = type;
    name = type?.name ?? "";
    description = type?.description ?? "";
    editing = true;
  }

  const save = async () => (await act(() => planTypes.save(target?.id ?? null, { name, description }, target?.version ?? null), "Plan type saved")) !== null;
  const setActive = (t: PlanType, active: number) => act(() => planTypes.save(t.id, { active }, t.version), active ? "Type is active" : "Type is inactive");

  async function remove() {
    const t = target;
    if (!t) return false;
    const used = t.plans + t.interests > 0;
    return (await (used ? setActive(t, 0) : act(() => planTypes.remove(t.id), "Moved to Trash"))) !== null;
  }
</script>

<Hero title="Plan types">
  {#snippet actions()}<Button onclick={() => edit()}>New type</Button>{/snippet}
</Hero>
<SettingsNav />
<Section from={types}>
  {#snippet children(rows)}
    <section class="card">
      <ul class="grid gap-3">
        {#each rows as t (t.id)}
          <li class="flex flex-wrap items-center gap-2">
            <span class="min-w-56 flex-1"><b class="break-words">{t.name}</b><span class="text-muted-foreground block text-sm">{plural(t.plans, "plan")}, {plural(t.interests, "interested customer")}{t.description ? `. ${t.description}` : ""}</span></span>
            <Chip tone={t.active ? "good" : "plain"}>{t.active ? "Active" : "Inactive"}</Chip>
            <Button variant="secondary" aria-label="Edit {t.name}" onclick={() => edit(t)}>Edit</Button>
            <Button variant="secondary" aria-label="{t.active ? 'Make inactive' : 'Make active'}: {t.name}" onclick={() => setActive(t, t.active ? 0 : 1)}>{t.active ? "Make inactive" : "Make active"}</Button>
            <Button variant="ghost" aria-label="Delete {t.name}" onclick={() => { target = t; deleting = true; }}>Delete</Button>
          </li>
        {:else}<li>No plan types. Add one so you can add plans.</li>
        {/each}
      </ul>
      <p class="text-muted-foreground mt-4 text-sm">An inactive type is hidden from new choices and stays on records that have it.</p>
    </section>
  {/snippet}
</Section>
<Ask bind:open={editing} title={target ? "Edit plan type" : "New plan type"} action="Save type" disabled={!name.trim()} onconfirm={save}>
  <div class="grid gap-1.5"><Label for="{uid}-name">Name</Label><Input id="{uid}-name" bind:value={name} maxlength={100} /></div>
  <div class="grid gap-1.5"><Label for="{uid}-text">Description</Label><Input id="{uid}-text" bind:value={description} maxlength={500} /></div>
</Ask>
{#if target}
  {@const used = target.plans + target.interests > 0}
  <Ask bind:open={deleting} title={used ? `${target.name} is in use` : `Move ${target.name} to Trash?`}
    detail={used ? `${plural(target.plans, "plan")} and ${plural(target.interests, "interested customer")} use it, so it can't be deleted. You can make it inactive.` : "You can restore it for 30 days."}
    action={used ? "Make inactive" : "Move to Trash"} danger={!used} onconfirm={remove} />
{/if}
